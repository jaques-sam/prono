Feature: A pass phrase of my own
  As a participant on the list of a survey with personal pass phrases
  I want only my own pass phrase to open it, and only with my name
  So that nobody else can answer it, or see my answers, in my name

  Background:
    Given the Prono app is open
    And "Ada Lovelace" and "Bob Ray" are on the list of the personal survey

  Scenario: My own pass phrase opens the survey
    When I enter the name "Ada Lovelace"
    And I enter the personal pass phrase of "Ada Lovelace"
    And I submit the pass phrase
    And I click the personal survey
    Then I see the question "Are you coming?"
    And I see no error

  Scenario: Somebody else's pass phrase does not let me in
    When I enter the name "Bob Ray"
    And I enter the personal pass phrase of "Ada Lovelace"
    And I submit the pass phrase
    And I click the personal survey
    Then I see the error "Wrong pass phrase"
    And I am not answering a survey

  Scenario: The shared pass phrase does not open it
    When I enter the pass phrase "open sesame"
    And I submit the pass phrase
    Then I am offered the Starship survey
    And I am not offered the personal survey
