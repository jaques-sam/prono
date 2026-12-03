Feature: Changing my name
  As a participant whose name is refused
  I want to go back to the name field
  So that I can use another name

  Background:
    Given the Prono app is open

  Scenario: Going back shows the start screen with my name
    Given I am answering the survey as "Sam Smith"
    When I go back to change my name
    Then I am on the start screen
    And the name fields show "Sam" and "Smith"

  Scenario: After a name that is taken I can use another name
    Given "Alice Adams" already answered from another device
    And I entered the name "Alice Adams"
    And I wait 1 seconds
    And I entered the pass phrase "open sesame"
    And I submitted the pass phrase
    When I click the quiz survey
    Then I see the error "For security reasons, this name can only fill in surveys on the device it first answered from"
    When I dismiss the error
    And I enter the name "Alice Baker"
    And I start the survey
    And I submit my answers
    Then I see the thanks to "Alice Baker"

  Scenario: The answers typed so far are not kept
    Given I am answering the survey as "Sam Smith"
    And I set the year of "First man on Mars landing" to 2040
    When I go back to change my name
    And I start the survey
    Then the year of "First man on Mars landing" no longer shows 2040

  Scenario: Going back is not possible while waiting for the server
    Given I am answering the survey as "Sam Smith"
    And the server does not respond
    When I submit my answers
    Then the "Other survey" button is disabled
