Feature: Closing the app
  As a participant
  I want my unfinished answers to be remembered when I close the app
  So that I can go on where I stopped

  Background:
    Given the Prono app is open

  Scenario: The answers typed so far are back after reopening the app
    Given I am answering the survey as "Sam Smith"
    And I set the year of "First man on Mars landing" to 2040
    When I close and reopen the app
    And I start the survey
    Then I am answering the survey
    And the year of "First man on Mars landing" shows 2040

  Scenario: The pass phrase is asked again after reopening the app
    Given I am answering the survey as "Sam Smith"
    When I close and reopen the app
    Then I am not answering a survey
    And there is no "Choose a survey:" button

  Scenario: Another name does not get the answers of somebody else
    Given I am answering the survey as "Sam Smith"
    And I set the year of "First man on Mars landing" to 2040
    And I close and reopen the app
    When I enter the name "Ann Jones"
    And I start the survey
    Then the year of "First man on Mars landing" no longer shows 2040
